import pytest


class TestCustomers:
    @pytest.fixture
    def session(self):
        engine = create_engine(DATABASE_URL)
        connection = engine.connect()
        transaction = connection.begin()
        maker = sessionmaker(bind=connection)
        yield maker()
        transaction.rollback()
        connection.close()

    @pytest.fixture
    def replica(self):
        engine = create_engine(REPLICA_URL)
        connection = engine.connect()
        transaction = connection.begin()
        maker = sessionmaker(bind=connection)
        yield maker()
        transaction.rollback()
        connection.close()


def shipping(weight, zone):
    if zone == "remote":
        return weight * 3
    return weight
