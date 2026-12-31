package com.example.structures;

public final class SortedList {
    public static final class Node {
        int value;
        Node next;

        Node(int value) {
            this.value = value;
        }
    }

    public static Node insertSorted(Node head, int value) {
        Node created = new Node(value);
        if (head == null || head.value >= value) {
            created.next = head;
            return created;
        }
        Node cursor = head;
        while (cursor.next != null && cursor.next.value < value) {
            cursor = cursor.next;
        }
        created.next = cursor.next;
        cursor.next = created;
        return head;
    }
}
